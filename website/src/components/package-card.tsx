/* A catalog card for a skill, MCP server, or mixed package: its name first, then who publishes it, what it does,
 * and along the bottom its trust and how many use it. Its version and tags are on its page. */

import {
  Badge,
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Num,
  StatusDot,
  TextLink,
  TriangleExclamationPointIcon,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import type { CatalogPackage } from "#api/client.ts";
import { byline, kindLabel, laneOf, transportsOf } from "#domain/catalog.ts";
import { compatibilityNote } from "#domain/targets.ts";
import { trustCopy } from "#domain/trust.ts";

interface PackageCardProps {
  readonly item: CatalogPackage;
  readonly installed?: boolean;
}

function laneLabel(item: CatalogPackage): string {
  const lane = laneOf(item);
  if (lane === "official") {
    return "Official";
  }
  return lane === "team" ? (item.teamName ?? "Team") : "Personal";
}

function stateChipFor(item: CatalogPackage, installed: boolean): ReactElement | null {
  if (item.deprecated !== null) {
    return <Badge variant="warning">Deprecated</Badge>;
  }
  if (installed) {
    return <Badge variant="success">Installed</Badge>;
  }
  if (item.restricted) {
    return <Badge variant="outline">{item.sharedWithYou ? "Shared with you" : "Restricted"}</Badge>;
  }
  return null;
}

/** Who stands behind it: Official, a team, or a person, with the publisher where that says more. */
function sourceLine(item: CatalogPackage): string {
  const laneText = laneLabel(item);
  const authorText = laneOf(item) === "official" ? null : byline(item);
  return authorText === null || authorText === laneText ? laneText : `${laneText} · ${authorText}`;
}

function PackageCard({ item, installed = false }: PackageCardProps): ReactElement {
  const hasSkills = item.kind === "skill" || item.kind === "mixed";
  const note = compatibilityNote(hasSkills, transportsOf(item));
  const trust = trustCopy(item.trustTier, item.mcpServers);
  const stateChip = stateChipFor(item, installed);

  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <TextLink
            variant="quiet"
            cover
            render={<Link to="/p/$ns/$pkg" params={{ ns: item.namespace, pkg: item.packageId }} />}
          >
            {item.name}
          </TextLink>
        </CardTitle>
        <CardDescription>
          {item.kind === "mixed" ? `${kindLabel(item)} · ` : ""}
          {sourceLine(item)}
        </CardDescription>
        {stateChip !== null && <CardAction>{stateChip}</CardAction>}
      </CardHeader>
      <CardContent className="flex-1">
        <div className="flex h-full flex-col gap-3">
          <p className="line-clamp-2 text-sm text-muted-foreground">{item.description}</p>
          <div className="mt-auto flex flex-wrap items-center justify-between gap-2 border-t border-edge pt-3 text-xs text-muted-foreground">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              {trust !== null && <StatusDot variant={trust.variant}>{trust.label}</StatusDot>}
              {note !== null && (
                <span className="inline-flex items-center gap-1 text-warning">
                  <TriangleExclamationPointIcon aria-hidden="true" className="size-3.5 shrink-0" />
                  <span>{note}</span>
                </span>
              )}
            </div>
            <span className="tabular-nums">
              <Num value={item.activeUsers} /> active
            </span>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

export { PackageCard };
export type { PackageCardProps };
