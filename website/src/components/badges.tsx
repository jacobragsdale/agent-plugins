/* Domain badges for visibility, publishing lane, and MCP trust tiers. */

import { Badge } from "@basis/ui";
import type { ReactElement } from "react";

import type { Lane } from "#domain/catalog.ts";
import type { TrustCopy } from "#domain/trust.ts";

function AccessBadge({
  restricted,
  sharedWithYou = false,
}: {
  readonly restricted: boolean;
  readonly sharedWithYou?: boolean;
}): ReactElement | null {
  if (!restricted) {
    return null;
  }
  return <Badge variant="outline">{sharedWithYou ? "Shared with you" : "Restricted"}</Badge>;
}

function LaneBadge({
  lane,
  teamName,
}: {
  readonly lane: Lane;
  readonly teamName?: string | null | undefined;
}): ReactElement {
  if (lane === "official") {
    return <Badge variant="info">Official</Badge>;
  }
  if (lane === "team") {
    return <Badge variant="secondary">{teamName ?? "Team"}</Badge>;
  }
  return <Badge variant="outline">Personal</Badge>;
}

function TrustBadge({ copy }: { readonly copy: TrustCopy | null }): ReactElement | null {
  if (copy === null) {
    return null;
  }
  return (
    <Badge variant={copy.variant} dot>
      {copy.label}
    </Badge>
  );
}

export { AccessBadge, LaneBadge, TrustBadge };
