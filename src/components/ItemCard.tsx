import { createContext, memo, useContext, useState, type JSX } from "react";
import { Badge, Button, Card, DropdownMenu, Heading, Text } from "@radix-ui/themes";
import { toAppError } from "../ipc/client";
import type { AppError } from "../ipc/client";
import type { CatalogComponent, CatalogItem, Connector, PackageKind } from "../ipc/schemas";
import { cardDomId, isInstalled, listPhrase, partCounts, unusableReason } from "../lib/marketplace";
import { missingRequired, strictestTier, testableConnectors, trustCopy } from "../lib/mcp";
import { componentLabel, primaryActionColor, primaryActionLabel, statusColor, statusLabel } from "../lib/status";

/** What a card offers beyond its main button, supplied once by the window rather than through every list. */
export type CardExtras = Readonly<{
  /** Opens the package's page in the marketplace portal, where teams, sharing, and versions are managed; null without a marketplace. */
  onDetails: ((item: CatalogItem) => void) | null;
  /** Pins the installed version, or with null lets it follow the marketplace again. */
  onPin: (item: CatalogItem, version: string | null) => Promise<void>;
  /** Chooses which apps an MCP server goes to. */
  onApps: (item: CatalogItem, componentId: string) => void;
  /** Fills in settings such as an API key an installed MCP server needs. */
  onSettings: (item: CatalogItem) => void;
  onTest: (item: CatalogItem, connector: Connector) => Promise<void>;
  /** Writes a Claude Cowork plugin zip of the package. */
  onExport: (item: CatalogItem) => Promise<void>;
  /** Shows the package that replaces a deprecated one. */
  onSwitch: (item: CatalogItem, replacement: string) => void;
}>;

export const CardExtrasContext = createContext<CardExtras | null>(null);

export const ItemCard = memo(function ItemCard({
  item,
  busy,
  allBusy,
  onChange,
  onManualChange,
  anchor,
  onError
}: Readonly<{
  item: CatalogItem;
  busy: boolean;
  allBusy: boolean;
  onChange: (item: CatalogItem, componentId?: string) => Promise<void>;
  onManualChange: (item: CatalogItem, manual: boolean, componentId?: string) => Promise<void>;
  /** The one copy of a card a link scrolls to; a bundle's copy of it has none. */
  anchor: boolean;
  onError: (error: AppError) => void;
}>): JSX.Element {
  // A package the marketplace no longer offers has no skill to reinstall.
  const manualLocked = busy || allBusy || item.status === "removed";
  const changeManual = (manual: boolean, componentId?: string): void => {
    onManualChange(item, manual, componentId).catch((reason: unknown) => {
      onError(toAppError(reason));
    });
  };
  const expandable = item.components.length > 1;
  const [componentsOpen, setComponentsOpen] = useState(true);
  const extras = useContext(CardExtrasContext);
  const unusable = item.status === "available" ? unusableReason(item) : null;
  const run = (task: Promise<void>): void => {
    task.catch((reason: unknown) => {
      onError(toAppError(reason));
    });
  };
  return (
    <Card className="skill-card" id={anchor ? cardDomId(item.id) : undefined}>
      <div className="skill-card-main">
        <div className="skill-copy">
          <div className="skill-title-row">
            <Heading as="h3" size="3">
              {item.name}
            </Heading>
            <Badge color="gray" variant="soft">
              {kindLabel(item.kind)}
            </Badge>
            <StatusBadges item={item} />
            {item.components.some((component) => component.kind === "skill") ? (
              <ManualInvocationToggle
                manual={item.manualInvocation}
                disabled={manualLocked}
                onToggle={() => {
                  changeManual(!item.manualInvocation);
                }}
              />
            ) : null}
          </div>
          <Text as="p" color="gray" size="2">
            {item.description}
          </Text>
          <DeprecationNote item={item} extras={extras} />
          <CardNotes item={item} unusable={unusable} extras={extras} />
          <ProvenanceNote item={item} />
          <MetaLine item={item} />
        </div>
        <div className="item-actions">
          <Button
            className="skill-action skill-action-primary"
            color={primaryActionColor(item.status)}
            disabled={busy || allBusy || unusable !== null}
            loading={busy}
            onClick={() => {
              onChange(item).catch((reason: unknown) => {
                onError(toAppError(reason));
              });
            }}
          >
            {packageActionLabel(item)}
          </Button>
          <MoreMenu item={item} extras={extras} disabled={busy || allBusy} run={run} />
        </div>
      </div>
      {expandable ? (
        <details
          className="component-list"
          open={componentsOpen}
          onToggle={(event) => {
            setComponentsOpen(event.currentTarget.open);
          }}
        >
          <summary>
            {String(item.components.length)} parts · {partCounts(item.components).join(" · ")}
          </summary>
          <ul>
            {item.components.map((component) => (
              <li key={`${component.kind}:${component.id}`}>
                <ComponentRow
                  item={item}
                  component={component}
                  busy={busy || allBusy}
                  manualLocked={manualLocked}
                  extras={extras}
                  onChange={() => onChange(item, component.id)}
                  onManualToggle={() => {
                    changeManual(!component.manualInvocation, component.id);
                  }}
                  run={run}
                />
              </li>
            ))}
          </ul>
        </details>
      ) : null}
    </Card>
  );
});

export function kindLabel(kind: PackageKind): string {
  switch (kind) {
    case "skill":
      return "Skill";
    case "mcp":
      return "MCP server";
    case "mixed":
      return "Skill + MCP server";
  }
}

function StatusBadges({ item }: Readonly<{ item: CatalogItem }>): JSX.Element {
  const tier = item.trustTier ?? strictestTier(item.connectors.map((connector) => connector.trustTier));
  const trust = tier === null ? null : trustCopy(tier);
  const meta = item.marketplace;
  return (
    <>
      {item.status === "available" || item.status === "installed" ? null : <Badge color={statusColor(item.status)}>{statusLabel(item.status)}</Badge>}
      {item.deprecated === null ? null : <Badge color="orange">Deprecated</Badge>}
      {item.pinnedVersion === null ? null : <Badge color="gray">Pinned at {item.pinnedVersion}</Badge>}
      {trust === null ? null : (
        <Badge color={trust.color} variant="outline" title={trust.explanation}>
          {trust.label}
        </Badge>
      )}
      {item.origin === "local" ? <Badge color="gray">From a folder</Badge> : null}
      {meta?.sharedWithYou === true ? <Badge color="blue">Shared with you</Badge> : meta?.restricted === true ? <Badge color="orange">Private</Badge> : null}
    </>
  );
}

/** A deprecated package says why, and offers the one that replaces it. */
function DeprecationNote({ item, extras }: Readonly<{ item: CatalogItem; extras: CardExtras | null }>): JSX.Element | null {
  const { deprecated } = item;
  if (deprecated === null) {
    return null;
  }
  const replacement = deprecated.replacedBy;
  const lead = replacement === null ? "Its publisher no longer recommends it." : `Its publisher recommends ${replacement} instead.`;
  return (
    <div className="skill-title-row">
      <Text color="orange" size="2">
        {lead}
        {deprecated.message === null ? "" : ` ${deprecated.message}`}
      </Text>
      {replacement === null || extras === null ? null : (
        <Button
          size="1"
          variant="soft"
          color="orange"
          onClick={() => {
            extras.onSwitch(item, replacement);
          }}
        >
          Switch to replacement
        </Button>
      )}
    </div>
  );
}

/** A package CI publishes from Git changes only through its repository; the portal and this window can't edit it. */
function ProvenanceNote({ item }: Readonly<{ item: CatalogItem }>): JSX.Element | null {
  const provenance = item.provenance;
  if (provenance?.managedByGit !== true) {
    return null;
  }
  const where = [provenance.sourceRepoUrl, provenance.sourceBranch === null ? null : `branch ${provenance.sourceBranch}`, provenance.sourcePath].filter((part) => part !== null).join(", ");
  return (
    <Text as="p" color="gray" size="1">
      Managed in Git{where.length === 0 ? "" : `: ${where}`}. Changes come from that repository.
    </Text>
  );
}

function MetaLine({ item }: Readonly<{ item: CatalogItem }>): JSX.Element | null {
  const meta = item.marketplace;
  const versions = [item.version === null ? null : `v${item.version}`, item.installedVersion !== null && item.installedVersion !== item.version ? `v${item.installedVersion} installed` : null].filter(
    (part) => part !== null
  );
  const parts = [
    meta?.publisher ?? null,
    meta?.teamName ?? null,
    ...versions,
    meta === null ? null : `${String(meta.installs)} install${meta.installs === 1 ? "" : "s"}`,
    meta === null ? null : `${String(meta.activeUsers)} active user${meta.activeUsers === 1 ? "" : "s"}`
  ].filter((part) => part !== null);
  if (parts.length === 0 && item.tags.length === 0) {
    return null;
  }
  return (
    <div className="marketplace-meta">
      <Text color="gray" size="1">
        {parts.join(" · ")}
      </Text>
      {item.tags.map((tag) => (
        <Badge key={tag} color="gray" variant="outline" size="1">
          {tag}
        </Badge>
      ))}
    </div>
  );
}

/** What stands between the person and using the item: no app here can take it, a missing program, or a setting to fill in. */
function CardNotes({ item, unusable, extras }: Readonly<{ item: CatalogItem; unusable: string | null; extras: CardExtras | null }>): JSX.Element {
  const installed = isInstalled(item.status);
  const missingSettings = installed ? [...new Set(item.connectors.flatMap(missingRequired))] : [];
  const missingPrograms = installed ? [...new Set(item.connectors.flatMap((connector) => (connector.missingProgram === null ? [] : [connector.missingProgram])))] : [];
  return (
    <>
      {unusable === null ? null : (
        <Text as="p" color="amber" size="2">
          Can't be added here: {unusable}
        </Text>
      )}
      {missingPrograms.length === 0 ? null : (
        <Text as="p" color="amber" size="2">
          Needs {listPhrase(missingPrograms)}, which isn't on this computer. Install it, or ask IT to, before the MCP server will work.
        </Text>
      )}
      {missingSettings.length === 0 || extras === null ? null : (
        <div className="skill-title-row">
          <Text color="amber" size="2">
            Needs {listPhrase(missingSettings)} before it works.
          </Text>
          <Button
            size="1"
            variant="soft"
            color="amber"
            onClick={() => {
              extras.onSettings(item);
            }}
          >
            Set…
          </Button>
        </div>
      )}
    </>
  );
}

/** Which of the less common actions apply to `item`. */
function menuChoices(
  item: CatalogItem,
  extras: CardExtras
): Readonly<{ details: boolean; soleConnector: string | null; settings: boolean; pin: string | null; unpin: boolean; tests: readonly Connector[] }> {
  const installed = isInstalled(item.status);
  const [only] = item.components;
  const followsMarketplace = installed && item.origin === "marketplace" && item.pinnedVersion === null;
  return {
    details: extras.onDetails !== null && item.marketplace !== null,
    soleConnector: item.components.length === 1 && only?.kind === "mcpServer" && installed ? only.id : null,
    settings: installed && item.connectors.some((connector) => connector.environment.length > 0),
    pin: followsMarketplace ? item.installedVersion : null,
    unpin: item.pinnedVersion !== null,
    // A package with several parts tests each server from its own row.
    tests: item.components.length === 1 ? testableConnectors(item) : []
  };
}

/** The card's less common actions, kept behind one button so the main one stays obvious. */
function MoreMenu({ item, extras, disabled, run }: Readonly<{ item: CatalogItem; extras: CardExtras | null; disabled: boolean; run: (task: Promise<void>) => void }>): JSX.Element | null {
  if (extras === null) {
    return null;
  }
  const choices = menuChoices(item, extras);
  const { soleConnector, pin } = choices;
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger disabled={disabled}>
        <Button variant="soft" color="gray" aria-label={`More for ${item.name}`}>
          More
          <DropdownMenu.TriggerIcon />
        </Button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Content>
        {choices.details ? (
          <DropdownMenu.Item
            onSelect={() => {
              extras.onDetails?.(item);
            }}
          >
            Open in portal
          </DropdownMenu.Item>
        ) : null}
        <DropdownMenu.Item
          onSelect={() => {
            run(extras.onExport(item));
          }}
        >
          Export for Claude Cowork…
        </DropdownMenu.Item>
        {choices.tests.map((connector) => (
          <DropdownMenu.Item
            key={connector.componentId}
            onSelect={() => {
              run(extras.onTest(item, connector));
            }}
          >
            Test connection
          </DropdownMenu.Item>
        ))}
        {choices.settings ? (
          <DropdownMenu.Item
            onSelect={() => {
              extras.onSettings(item);
            }}
          >
            MCP server settings…
          </DropdownMenu.Item>
        ) : null}
        {soleConnector === null ? null : (
          <DropdownMenu.Item
            onSelect={() => {
              extras.onApps(item, soleConnector);
            }}
          >
            Choose apps…
          </DropdownMenu.Item>
        )}
        {pin === null ? null : (
          <DropdownMenu.Item
            onSelect={() => {
              run(extras.onPin(item, pin));
            }}
          >
            Pin at {pin}
          </DropdownMenu.Item>
        )}
        {choices.unpin ? (
          <DropdownMenu.Item
            onSelect={() => {
              run(extras.onPin(item, null));
            }}
          >
            Unpin and follow updates
          </DropdownMenu.Item>
        ) : null}
      </DropdownMenu.Content>
    </DropdownMenu.Root>
  );
}

/** Whether a skill runs only when asked. Clicking flips it and reinstalls the skill with the new setting. */
function ManualInvocationToggle({ manual, disabled, onToggle }: Readonly<{ manual: boolean; disabled: boolean; onToggle: () => void }>): JSX.Element {
  return (
    <Badge asChild color={manual ? "blue" : "gray"} variant={manual ? "soft" : "outline"}>
      <button
        type="button"
        className="manual-invocation-toggle"
        aria-pressed={manual}
        disabled={disabled}
        title={manual ? "Click to let the AI use this on its own." : "Click to use this only when you ask for it."}
        onClick={onToggle}
      >
        {manual ? "Only when you ask" : "Used automatically"}
      </button>
    </Badge>
  );
}

function packageActionLabel(item: CatalogItem): string {
  if (item.status === "partiallyInstalled" && item.components.some((component) => component.status === "available")) {
    return "Install remaining";
  }
  return primaryActionLabel(item.status);
}

function ComponentRow({
  item,
  component,
  busy,
  manualLocked,
  extras,
  onChange,
  onManualToggle,
  run
}: Readonly<{
  item: CatalogItem;
  component: CatalogComponent;
  busy: boolean;
  manualLocked: boolean;
  extras: CardExtras | null;
  onChange: () => Promise<void>;
  onManualToggle: () => void;
  run: (task: Promise<void>) => void;
}>): JSX.Element {
  const label = componentLabel(component.kind);
  const server = component.kind === "mcpServer" && isInstalled(component.status) ? (item.connectors.find((connector) => connector.componentId === component.id) ?? null) : null;
  return (
    <div className="component-row">
      <div className="component-copy">
        <div className="skill-title-row">
          <Text size="2">{component.id}</Text>
          {label === null ? null : (
            <Badge color="gray" variant="soft">
              {label}
            </Badge>
          )}
          {component.status === "available" || component.status === "installed" ? null : <Badge color={statusColor(component.status)}>{statusLabel(component.status)}</Badge>}
          {component.kind === "skill" ? <ManualInvocationToggle manual={component.manualInvocation} disabled={manualLocked} onToggle={onManualToggle} /> : null}
        </div>
        <Text as="p" color="gray" size="2">
          {component.description}
        </Text>
        {component.excludedApps.length === 0 ? null : (
          <Text as="p" color="gray" size="1">
            Kept out of {String(component.excludedApps.length)} app{component.excludedApps.length === 1 ? "" : "s"}.
          </Text>
        )}
      </div>
      {server === null || extras === null ? null : (
        <>
          {server.installedApps.length === 0 ? null : (
            <Button
              size="1"
              variant="soft"
              color="gray"
              disabled={busy}
              onClick={() => {
                run(extras.onTest(item, server));
              }}
            >
              Test
            </Button>
          )}
          <Button
            size="1"
            variant="soft"
            color="gray"
            disabled={busy}
            onClick={() => {
              extras.onApps(item, component.id);
            }}
          >
            Apps…
          </Button>
        </>
      )}
      <Button
        className="skill-action"
        size="1"
        color={primaryActionColor(component.status)}
        disabled={busy}
        loading={busy}
        onClick={() => {
          run(onChange());
        }}
      >
        {primaryActionLabel(component.status)}
      </Button>
    </div>
  );
}
