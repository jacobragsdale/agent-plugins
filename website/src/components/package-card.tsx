/* Editorial catalog card for a Skill, MCP server, or mixed package. */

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
  TypographyEyebrow,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import type { CatalogPackage } from "#api/client.ts";
import { byline, kindLabel, laneOf, transportsOf } from "#domain/catalog.ts";
import { compatibilityNote } from "#domain/targets.ts";
import { trustCopy } from "#domain/trust.ts";

const maxVisibleTags = 3;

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

function PackageCard({ item, installed = false }: PackageCardProps): ReactElement {
  const lane = laneOf(item);
  const laneText = laneLabel(item);
  const hasSkills = item.kind === "skill" || item.kind === "mixed";
  const note = compatibilityNote(hasSkills, transportsOf(item));
  const trust = trustCopy(item.trustTier, item.mcpServers);
  const visibleTags = item.tags.slice(0, maxVisibleTags);
  const authorText = lane === "official" ? null : byline(item);
  const showByline = authorText !== null && authorText !== laneText;
  const stateChip = stateChipFor(item, installed);

  return (
    <Card>
      <CardHeader>
        <TypographyEyebrow>
          {kindLabel(item)} · {laneText}
        </TypographyEyebrow>
        <CardTitle>
          <TextLink
            variant="quiet"
            cover
            render={<Link to="/p/$ns/$pkg" params={{ ns: item.namespace, pkg: item.packageId }} />}
          >
            {item.name}
          </TextLink>
        </CardTitle>
        {showByline && <CardDescription>{authorText}</CardDescription>}
        {stateChip !== null && <CardAction>{stateChip}</CardAction>}
      </CardHeader>
      <CardContent className="flex-1">
        <div className="flex h-full flex-col gap-3">
          <p className="line-clamp-2 text-sm text-muted-foreground">{item.description}</p>
          <div className="mt-auto flex flex-wrap items-center justify-between gap-2 border-t border-edge pt-3 text-xs text-muted-foreground">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              {trust !== null && <StatusDot variant={trust.variant}>{trust.label}</StatusDot>}
              {visibleTags.length > 0 && <span>{visibleTags.join(" · ")}</span>}
              {note !== null && (
                <span className="inline-flex items-center gap-1 text-warning">
                  <TriangleExclamationPointIcon aria-hidden="true" className="size-3.5 shrink-0" />
                  <span>{note}</span>
                </span>
              )}
            </div>
            <div className="flex items-center gap-2 tabular-nums">
              <span>
                <Num value={item.activeUsers} /> active
              </span>
              <span aria-hidden="true">·</span>
              <span>v{item.version}</span>
            </div>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

export { PackageCard };
export type { PackageCardProps };
