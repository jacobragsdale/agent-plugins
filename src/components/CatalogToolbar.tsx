import type { JSX, ReactNode } from "react";
import { Badge, Button, Select, Spinner, Tabs, Text, TextField, VisuallyHidden } from "@radix-ui/themes";
import type { PreflightCheck } from "../ipc/schemas";
import type { CardSort } from "../lib/feed";
import { TABS } from "../lib/tabs";
import type { CatalogTab } from "../lib/tabs";

export function StatusButton({ problems, disabled, onClick }: Readonly<{ problems: readonly PreflightCheck[]; disabled: boolean; onClick: () => void }>): JSX.Element {
  const problem = problems.at(0) ?? null;
  return (
    <Button variant="soft" {...(problem === null ? {} : { color: "red" as const })} disabled={disabled} onClick={onClick}>
      <span className="identity-chip">
        <span className={problem === null ? "status-dot" : "status-dot status-dot-problem"} aria-hidden="true" />
        {statusButtonLabel(problems)}
      </span>
    </Button>
  );
}

function statusButtonLabel(problems: readonly PreflightCheck[]): string {
  const problem = problems.at(0);
  if (problem === undefined) {
    return "Status";
  }
  return problems.length === 1 ? problem.title : `${String(problems.length)} problems`;
}

/** The order of cards inside a space and of search ties. */
export function SortSelect({ sort, onSortChange }: Readonly<{ sort: CardSort; onSortChange: (sort: CardSort) => void }>): JSX.Element {
  return (
    <Select.Root
      size="1"
      value={sort}
      onValueChange={(value) => {
        onSortChange(value === "name" ? "name" : "used");
      }}
    >
      <Select.Trigger aria-label="Sort" />
      <Select.Content>
        <Select.Item value="used">Most used</Select.Item>
        <Select.Item value="name">By name</Select.Item>
      </Select.Content>
    </Select.Root>
  );
}

/** Installed, Skills, MCP Servers, Bundles. Installed's badge counts what needs attention; the others count what they list. */
export function CatalogTabs({ badges }: Readonly<{ badges: Readonly<Record<CatalogTab, number>> }>): JSX.Element {
  return (
    <Tabs.List className="catalog-tabs" aria-label="Sections">
      {TABS.map(({ value, label }) => (
        <Tabs.Trigger key={value} value={value}>
          {label}
          {badges[value] === 0 ? null : value === "installed" ? (
            <Badge className="tab-badge" color="amber" variant="solid" title="Updates and packages that need attention">
              {String(badges[value])}
            </Badge>
          ) : (
            <Text className="tab-badge" color="gray" size="1">
              {String(badges[value])}
            </Text>
          )}
        </Tabs.Trigger>
      ))}
    </Tabs.List>
  );
}

export function CatalogToolbar({
  query,
  matches,
  onQueryChange,
  children
}: Readonly<{ query: string; matches: string | null; onQueryChange: (query: string) => void; children?: ReactNode }>): JSX.Element {
  return (
    <div className="catalog-toolbar">
      <VisuallyHidden>
        <label htmlFor="package-search">Search skills, MCP servers, and bundles</label>
      </VisuallyHidden>
      <TextField.Root
        id="package-search"
        type="search"
        className="search-field"
        placeholder="Search skills, MCP servers, publishers, tags…"
        value={query}
        onChange={(event) => {
          onQueryChange(event.currentTarget.value);
        }}
      />
      {matches === null ? null : (
        <Text color="gray" size="1">
          {matches}
        </Text>
      )}
      <div className="toolbar-actions">{children}</div>
    </div>
  );
}

/** The header line for a failed check, in words a person acts on; System status has the technical detail. */
export function plainProblem(problem: PreflightCheck): string {
  if (problem.id.startsWith("auth.") || problem.id === "host.domain") {
    return "Can't sign you in to the marketplace. Are you connected to the corporate network or VPN?";
  }
  if (problem.id === "server.health" || problem.id === "host.dns" || problem.id === "host.serverUrl") {
    return "Can't reach the marketplace. Check your connection or VPN.";
  }
  if (problem.id === "host.tls") {
    return "This computer doesn't trust the marketplace's certificate. Ask IT.";
  }
  if (problem.id === "server.clientVersion") {
    return "This version of Agent Plugins is too old for the marketplace. Download the new one.";
  }
  return `${problem.title}: ${problem.detail}`;
}

export function SyncMeta({
  checked,
  checking,
  problems,
  blocked,
  newVersion,
  onGetNewVersion
}: Readonly<{ checked: string; checking: boolean; problems: readonly PreflightCheck[]; blocked: boolean; newVersion: boolean; onGetNewVersion: () => void }>): JSX.Element {
  const problem = problems.at(0) ?? null;
  return (
    <>
      <div className="sync-meta">
        <Text color="gray" size="1">
          Last checked: {checked}
        </Text>
        {checking ? (
          <Text className="sync-checking" color="gray" size="1" role="status">
            <Spinner size="1" /> Checking…
          </Text>
        ) : null}
        {newVersion && problem === null ? (
          <Button size="1" variant="ghost" onClick={onGetNewVersion}>
            A new version of Agent Plugins is available. Get it
          </Button>
        ) : null}
      </div>
      {problem === null ? null : (
        <Text as="p" color="red" size="2">
          {plainProblem(problem)}
          {problems.length > 1 ? ` (+${String(problems.length - 1)} more)` : ""}
          {blocked ? " Agent Plugins can't install or update packages until this is fixed." : ""} Open Status for details.
        </Text>
      )}
    </>
  );
}
