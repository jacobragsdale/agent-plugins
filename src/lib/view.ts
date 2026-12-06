import type { AppIdentity, BundleState, CatalogItem } from "../ipc/schemas";
import { compareCards, rankSpaces } from "./feed";
import type { CardSort, Space, SpaceTier } from "./feed";
import type { LabeledBundle } from "./onboarding";
import { matchesAllWords, searchItems } from "./search";
import type { SearchDoc } from "./search";
import { inTab } from "./tabs";
import type { CatalogTab } from "./tabs";

/** Close matches show only when fewer full matches than this came back. */
const CLOSE_BELOW = 5;

/** What one tab shows for the current search. */
export type TabView =
  | Readonly<{ kind: "bundles"; kits: readonly LabeledBundle[]; bundles: readonly BundleState[] }>
  | Readonly<{ kind: "search"; matches: readonly CatalogItem[]; close: readonly CatalogItem[] }>
  | Readonly<{ kind: "installed"; items: readonly CatalogItem[] }>
  | Readonly<{ kind: "spaces"; spaces: readonly Space[] }>;

export type TabViewInput = Readonly<{
  tab: CatalogTab;
  query: string;
  sort: CardSort;
  items: readonly CatalogItem[];
  bundles: readonly BundleState[];
  kits: readonly LabeledBundle[];
  docs: readonly SearchDoc[];
  tiers: ReadonlyMap<string, SpaceTier>;
  identity: AppIdentity | null;
}>;

function bundleMatches(bundle: BundleState, query: string): boolean {
  return matchesAllWords(`${bundle.id} ${bundle.name} ${bundle.description}`, query);
}

/**
 * A tab's content. Bundles filter by every word; the package tabs rank a
 * search flat across every space, list Installed by what needs attention,
 * and otherwise group by space.
 */
export function tabView(input: TabViewInput): TabView {
  const { tab, query, sort } = input;
  if (tab === "bundles") {
    return { kind: "bundles", kits: input.kits.filter((kit) => bundleMatches(kit.bundle, query)), bundles: input.bundles.filter((bundle) => bundleMatches(bundle, query)) };
  }
  if (query.trim().length > 0) {
    const results = searchItems(
      input.docs.filter((doc) => inTab(doc.item, tab)),
      query
    );
    return { kind: "search", matches: results.matches, close: results.matches.length < CLOSE_BELOW ? results.close : [] };
  }
  const items = input.items.filter((item) => inTab(item, tab));
  if (tab === "installed") {
    return { kind: "installed", items: [...items].sort(compareCards(sort)) };
  }
  return { kind: "spaces", spaces: rankSpaces(items, input.tiers, input.identity, sort) };
}

/** How many cards the view holds, counting each space's packages. */
export function viewSize(view: TabView): number {
  switch (view.kind) {
    case "bundles":
      return view.kits.length + view.bundles.length;
    case "search":
      return view.matches.length + view.close.length;
    case "installed":
      return view.items.length;
    case "spaces":
      return view.spaces.reduce((total, space) => total + space.items.length, 0);
  }
}

/** The count beside the search box: "12 matches", or "1 match and 6 close"; null with no search. */
export function matchesLabel(view: TabView, query: string): string | null {
  if (query.trim().length === 0) {
    return null;
  }
  if (view.kind !== "search") {
    const size = viewSize(view);
    return `${String(size)} ${size === 1 ? "match" : "matches"}`;
  }
  const lead = `${String(view.matches.length)} ${view.matches.length === 1 ? "match" : "matches"}`;
  return view.close.length === 0 ? lead : `${lead} and ${String(view.close.length)} close`;
}
