import type { JSX } from "react";
import { Button } from "@radix-ui/themes";
import type { CatalogItem } from "../ipc/schemas";
import { pagedSpaces } from "../lib/feed";
import type { TabView } from "../lib/view";
import { BundleList } from "./Bundles";
import type { BundleActions } from "./Bundles";
import { ItemList, SpaceGroup } from "./ItemList";
import type { CardHandlers } from "./ItemList";

/** Which spaces are open and how far each list is paged; none of it is saved. */
export type Paging = Readonly<{
  /** Spaces the person opened (true) or closed (false); the rest follow the default. */
  toggled: ReadonlyMap<string, boolean>;
  defaultOpen: ReadonlySet<string>;
  /** Spaces showing every card. */
  showAll: ReadonlySet<string>;
  tailShown: number;
  resultsShown: number;
  /** A space a link asked for: shown, open, and in full whatever the paging says. */
  revealSpace: string | null;
}>;

export type PagingHandlers = Readonly<{
  onToggleSpace: (namespace: string, open: boolean) => void;
  onShowAllSpace: (namespace: string) => void;
  onShowMoreSpaces: () => void;
  onShowMoreResults: () => void;
}>;

export function CatalogView({
  view,
  items,
  paging,
  pagingHandlers,
  cards,
  bundles,
  onManageBundles
}: Readonly<{
  view: TabView;
  /** Every package, for bundle members. */
  items: readonly CatalogItem[];
  paging: Paging;
  pagingHandlers: PagingHandlers;
  cards: CardHandlers;
  bundles: BundleActions;
  onManageBundles: (() => void) | null;
}>): JSX.Element {
  switch (view.kind) {
    case "bundles":
      return <BundleList starterKits={view.kits} bundles={view.bundles} items={items} actions={bundles} onManage={onManageBundles} />;
    case "search":
      return (
        <div className="sources-list">
          <ItemList title={null} items={view.matches} shown={paging.resultsShown} handlers={cards} onShowMore={pagingHandlers.onShowMoreResults} />
          <ItemList title="Close matches" items={view.close} shown={view.close.length} handlers={cards} onShowMore={pagingHandlers.onShowMoreResults} />
        </div>
      );
    case "installed":
      return (
        <div className="sources-list">
          <ItemList title={null} items={view.items} shown={paging.resultsShown} handlers={cards} onShowMore={pagingHandlers.onShowMoreResults} />
        </div>
      );
    case "spaces": {
      const { visible, hidden } = pagedSpaces(view.spaces, paging.tailShown, paging.revealSpace);
      return (
        <div className="sources-list">
          {visible.map((space) => {
            const revealed = space.namespace === paging.revealSpace;
            return (
              <SpaceGroup
                key={space.namespace}
                space={space}
                expanded={revealed || (paging.toggled.get(space.namespace) ?? paging.defaultOpen.has(space.namespace))}
                showAll={revealed || paging.showAll.has(space.namespace)}
                handlers={cards}
                onToggle={pagingHandlers.onToggleSpace}
                onShowAll={pagingHandlers.onShowAllSpace}
              />
            );
          })}
          {hidden === 0 ? null : (
            <Button className="show-more" variant="soft" color="gray" onClick={pagingHandlers.onShowMoreSpaces}>
              Show more spaces ({String(hidden)} more)
            </Button>
          )}
        </div>
      );
    }
  }
}
