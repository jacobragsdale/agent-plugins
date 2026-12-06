import { memo } from "react";
import type { JSX } from "react";
import { Badge, Button, Heading, Text } from "@radix-ui/themes";
import type { AppError } from "../ipc/client";
import type { CatalogItem } from "../ipc/schemas";
import { GROUP_PAGE, groupSummary, page } from "../lib/feed";
import type { Space } from "../lib/feed";
import { cardDomId } from "../lib/marketplace";
import { ItemCard } from "./ItemCard";

/** What every card in a list needs from the window. */
export type CardHandlers = Readonly<{
  busyIds: ReadonlySet<string>;
  allBusy: boolean;
  onItemChange: (item: CatalogItem, componentId?: string) => Promise<void>;
  onManualChange: (item: CatalogItem, manual: boolean, componentId?: string) => Promise<void>;
  onError: (error: AppError) => void;
}>;

function Cards({ items, handlers }: Readonly<{ items: readonly CatalogItem[]; handlers: CardHandlers }>): JSX.Element {
  return (
    <>
      {items.map((item) => (
        <ItemCard
          key={item.id}
          item={item}
          busy={handlers.busyIds.has(item.id)}
          allBusy={handlers.allBusy}
          onChange={handlers.onItemChange}
          onManualChange={handlers.onManualChange}
          anchor
          onError={handlers.onError}
        />
      ))}
    </>
  );
}

/** A flat list, `shown` cards at a time, then **Show more**. */
export function ItemList({
  title,
  items,
  shown,
  handlers,
  onShowMore
}: Readonly<{ title: string | null; items: readonly CatalogItem[]; shown: number; handlers: CardHandlers; onShowMore: () => void }>): JSX.Element | null {
  if (items.length === 0) {
    return null;
  }
  const { visible, hidden } = page(items, shown);
  return (
    <section className="source-group">
      {title === null ? null : (
        <Heading as="h2" size="4">
          {title}
        </Heading>
      )}
      <div className="skills-list">
        <Cards items={visible} handlers={handlers} />
      </div>
      {hidden === 0 ? null : (
        <Button className="show-more" variant="soft" color="gray" onClick={onShowMore}>
          Show more ({String(hidden)} more)
        </Button>
      )}
    </section>
  );
}

/**
 * One space's packages in a tab. Collapsed, it creates no cards: that is
 * what keeps thousands of packages fast. Expanded, it shows its first
 * {@link GROUP_PAGE}, then **Show all**.
 */
export const SpaceGroup = memo(function SpaceGroup({
  space,
  expanded,
  showAll,
  handlers,
  onToggle,
  onShowAll
}: Readonly<{ space: Space; expanded: boolean; showAll: boolean; handlers: CardHandlers; onToggle: (namespace: string, open: boolean) => void; onShowAll: (namespace: string) => void }>): JSX.Element {
  const summary = groupSummary(space.items);
  const { visible, hidden } = page(space.items, showAll ? space.items.length : GROUP_PAGE);
  return (
    <section className="source-group space-group" id={cardDomId(`space:${space.namespace}`)}>
      <details
        open={expanded}
        onToggle={(event) => {
          const open = event.currentTarget.open;
          if (open !== expanded) {
            onToggle(space.namespace, open);
          }
        }}
      >
        <summary className="space-summary">
          <Heading as="h2" size="4">
            {space.label}
          </Heading>
          <Text color="gray" size="1">
            {String(summary.total)} package{summary.total === 1 ? "" : "s"}
            {summary.installed === 0 ? "" : ` · ${String(summary.installed)} installed`}
          </Text>
          {summary.updates === 0 ? null : (
            <Badge color="amber">
              {String(summary.updates)} update{summary.updates === 1 ? "" : "s"}
            </Badge>
          )}
        </summary>
        {expanded ? (
          <>
            <div className="skills-list">
              <Cards items={visible} handlers={handlers} />
            </div>
            {hidden === 0 ? null : (
              <Button
                className="show-more"
                variant="soft"
                color="gray"
                onClick={() => {
                  onShowAll(space.namespace);
                }}
              >
                Show all {String(space.items.length)}
              </Button>
            )}
          </>
        ) : null}
      </details>
    </section>
  );
});
