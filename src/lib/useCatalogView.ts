import { useMemo } from "react";
import type { AppState } from "../ipc/schemas";
import { defaultExpanded, spaceTiers } from "./feed";
import type { CardSort } from "./feed";
import { isInstalled } from "./marketplace";
import { starterKitBundles } from "./onboarding";
import { searchDocs } from "./search";
import type { CatalogTab } from "./tabs";
import { tabView } from "./view";
import type { TabView } from "./view";

/**
 * The open tab and what it shows. Tiers and search documents are built once
 * per state, so a keystroke only scores them. Until the person picks a tab,
 * Installed opens when something is installed, else Skills.
 */
export function useCatalogView(state: AppState | null, chosenTab: CatalogTab | null, query: string, sort: CardSort): Readonly<{ tab: CatalogTab; view: TabView; defaultOpen: ReadonlySet<string> }> {
  const items = useMemo(() => state?.items ?? [], [state]);
  const bundles = useMemo(() => state?.bundles ?? [], [state]);
  const identity = state?.identity ?? null;
  const tab: CatalogTab = chosenTab ?? (items.some((item) => isInstalled(item.status)) ? "installed" : "skills");
  const tiers = useMemo(() => spaceTiers(items, identity), [items, identity]);
  const docs = useMemo(() => searchDocs(items, (namespace) => tiers.get(namespace) ?? 5), [items, tiers]);
  const kits = useMemo(() => (state === null ? [] : starterKitBundles(state)), [state]);
  const view = useMemo(() => tabView({ tab, query, sort, items, bundles, kits, docs, tiers, identity }), [tab, query, sort, items, bundles, kits, docs, tiers, identity]);
  const defaultOpen = useMemo(() => (view.kind === "spaces" ? defaultExpanded(view.spaces) : new Set<string>()), [view]);
  return { tab, view, defaultOpen };
}
