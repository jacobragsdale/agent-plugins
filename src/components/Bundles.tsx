import { memo, useState } from "react";
import type { JSX } from "react";
import { Badge, Button, Card, DropdownMenu, Heading, Text } from "@radix-ui/themes";
import { toAppError } from "../ipc/client";
import type { AppError } from "../ipc/client";
import type { BulkAction, BundleState, CatalogItem } from "../ipc/schemas";
import { bundleSummary, cardDomId } from "../lib/marketplace";
import type { BundleSummary } from "../lib/marketplace";
import type { LabeledBundle } from "../lib/onboarding";
import { ItemCard } from "./ItemCard";

function primaryAction(summary: BundleSummary): Readonly<{ label: string; action: BulkAction; color: "green" | "red" }> {
  switch (summary.action) {
    case "install":
    case "empty":
      return { label: "Install all", action: "install", color: "green" };
    case "installRest":
      return { label: "Install the rest", action: "install", color: "green" };
    case "installed":
      return { label: "Uninstall all", action: "uninstall", color: "red" };
  }
}

/** What every bundle card needs from the window. */
export type BundleActions = Readonly<{
  busyBundles: ReadonlyMap<string, BulkAction>;
  busyIds: ReadonlySet<string>;
  allBusy: boolean;
  onRun: (bundle: BundleState, action: BulkAction) => Promise<void>;
  onExport: (bundle: BundleState) => Promise<void>;
  /** Opens the bundle's portal page, where its members and access are managed; null without a marketplace. */
  onOpenPortal: ((bundle: BundleState) => void) | null;
  onItemChange: (item: CatalogItem, componentId?: string) => Promise<void>;
  onManualChange: (item: CatalogItem, manual: boolean, componentId?: string) => Promise<void>;
  onError: (error: AppError) => void;
}>;

function compositionText(bundle: BundleState): string {
  const { skills, mcpServers } = bundle.composition;
  const parts = [`${String(skills)} skill${skills === 1 ? "" : "s"}`];
  if (mcpServers > 0) {
    parts.push(`${String(mcpServers)} MCP server${mcpServers === 1 ? "" : "s"}`);
  }
  return parts.join(" · ");
}

/** One bundle: install it all at once, export it for Claude Cowork, or open its members. */
export const BundleCard = memo(function BundleCard({
  bundle,
  items,
  label,
  anchor,
  actions
}: Readonly<{ bundle: BundleState; items: readonly CatalogItem[]; label: string | null; anchor: boolean; actions: BundleActions }>): JSX.Element {
  // Member cards mount only while the bundle is open: each is a full card with its own menu.
  const [open, setOpen] = useState(false);
  const summary = bundleSummary(bundle, items);
  const primary = primaryAction(summary);
  const running = actions.busyBundles.get(bundle.id) ?? null;
  const busy = actions.allBusy || running !== null;
  const { onOpenPortal, onError } = actions;
  return (
    <Card className="skill-card" id={anchor ? cardDomId(bundle.id) : undefined}>
      <div className="skill-card-main">
        <div className="skill-copy">
          <div className="skill-title-row">
            <Heading as="h3" size="3">
              {bundle.name}
            </Heading>
            <Badge color="gray" variant="soft">
              Bundle
            </Badge>
            {label === null ? null : <Badge color="teal">{label}</Badge>}
            {bundle.sharedWithYou ? <Badge color="blue">Shared with you</Badge> : bundle.restricted ? <Badge color="orange">Private</Badge> : null}
          </div>
          {bundle.description.length === 0 ? null : (
            <Text as="p" color="gray" size="2">
              {bundle.description}
            </Text>
          )}
          <div className="marketplace-meta">
            <Text color="gray" size="1">
              {bundle.namespace} · {compositionText(bundle)} · {String(summary.installed)} of {String(summary.members.length)} installed
            </Text>
          </div>
        </div>
        <div className="item-actions">
          <Button
            className="skill-action skill-action-primary"
            color={primary.color}
            disabled={busy || summary.action === "empty"}
            loading={running === primary.action}
            onClick={() => {
              actions.onRun(bundle, primary.action).catch((reason: unknown) => {
                onError(toAppError(reason));
              });
            }}
          >
            {primary.label}
          </Button>
          <DropdownMenu.Root>
            <DropdownMenu.Trigger disabled={busy}>
              <Button variant="soft" color="gray" aria-label={`More for ${bundle.name}`}>
                More
                <DropdownMenu.TriggerIcon />
              </Button>
            </DropdownMenu.Trigger>
            <DropdownMenu.Content>
              {onOpenPortal === null ? null : (
                <DropdownMenu.Item
                  onSelect={() => {
                    onOpenPortal(bundle);
                  }}
                >
                  Open in portal
                </DropdownMenu.Item>
              )}
              <DropdownMenu.Item
                onSelect={() => {
                  actions.onExport(bundle).catch((reason: unknown) => {
                    onError(toAppError(reason));
                  });
                }}
              >
                Export for Claude Cowork…
              </DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu.Root>
        </div>
      </div>
      <details
        className="component-list"
        open={open}
        onToggle={(event) => {
          setOpen(event.currentTarget.open);
        }}
      >
        <summary>What's in it</summary>
        {open ? (
          <div className="bundle-members">
            {summary.members.map((item) => (
              <ItemCard
                key={item.id}
                item={item}
                busy={actions.busyIds.has(item.id)}
                allBusy={busy}
                anchor={false}
                onChange={actions.onItemChange}
                onManualChange={actions.onManualChange}
                onError={onError}
              />
            ))}
            {summary.missing > 0 ? (
              <Text as="p" color="gray" size="1">
                {String(summary.missing)} more {summary.missing === 1 ? "isn't" : "aren't"} available to you yet.
              </Text>
            ) : null}
          </div>
        ) : null}
      </details>
    </Card>
  );
});

/** The Bundles tab: the person's team starter kits first, then every bundle the search keeps. */
export function BundleList({
  starterKits,
  bundles,
  items,
  actions,
  onManage
}: Readonly<{ starterKits: readonly LabeledBundle[]; bundles: readonly BundleState[]; items: readonly CatalogItem[]; actions: BundleActions; onManage: (() => void) | null }>): JSX.Element {
  const kitIds = new Set(starterKits.map((kit) => kit.bundle.id));
  const rest = bundles.filter((bundle) => !kitIds.has(bundle.id));
  return (
    <div className="sources-list">
      {starterKits.length === 0 ? null : (
        <section className="source-group">
          <div className="source-heading">
            <div>
              <Heading as="h2" size="4">
                Starter kits from your teams
              </Heading>
              <Text as="p" color="gray" size="2">
                What your teams recommend for everyone who joins them.
              </Text>
            </div>
          </div>
          <div className="skills-list">
            {starterKits.map(({ bundle, label }) => (
              <BundleCard key={bundle.id} bundle={bundle} items={items} label={label} anchor actions={actions} />
            ))}
          </div>
        </section>
      )}
      <section className="source-group">
        <div className="source-heading">
          <div>
            <Heading as="h2" size="4">
              Bundles
            </Heading>
            <Text as="p" color="gray" size="2">
              Sets of skills and MCP servers to install together. You can still install each one on its own.
            </Text>
          </div>
          {onManage === null ? null : (
            <div className="source-group-actions">
              <Button size="1" variant="soft" color="gray" onClick={onManage}>
                Create or edit bundles in the portal
              </Button>
            </div>
          )}
        </div>
        <div className="skills-list">
          {rest.map((bundle) => (
            <BundleCard key={bundle.id} bundle={bundle} items={items} label={null} anchor actions={actions} />
          ))}
          {rest.length === 0 && starterKits.length === 0 ? <Text color="gray">No bundles to show.</Text> : null}
        </div>
      </section>
    </div>
  );
}
