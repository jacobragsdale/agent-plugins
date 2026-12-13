/* Editorial cards for Bundles and team Starter Kits. */

import {
  Card,
  CardAction,
  CardContent,
  CardHeader,
  CardTitle,
  TextLink,
  TypographyEyebrow,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import type { CatalogBundle } from "#api/client.ts";
import { compositionText, laneOf } from "#domain/catalog.ts";

import { AccessBadge } from "./badges.tsx";
import { InstallButton } from "./install-button.tsx";

function bundleLaneLabel(namespace: string): string {
  const lane = laneOf({ namespace });
  if (lane === "official") {
    return "Official";
  }
  return lane === "team" ? namespace : "Personal";
}

function BundleCard({ bundle }: { readonly bundle: CatalogBundle }): ReactElement {
  return (
    <Card>
      <CardHeader>
        <TypographyEyebrow>Bundle · {bundleLaneLabel(bundle.namespace)}</TypographyEyebrow>
        <CardTitle>
          <TextLink
            variant="quiet"
            cover
            render={<Link to="/b/$ns/$id" params={{ id: bundle.bundleId, ns: bundle.namespace }} />}
          >
            {bundle.name}
          </TextLink>
        </CardTitle>
        {bundle.restricted && (
          <CardAction>
            <AccessBadge restricted={bundle.restricted} sharedWithYou={bundle.sharedWithYou} />
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="flex-1">
        <div className="flex h-full flex-col gap-3">
          <p className="line-clamp-2 text-sm text-muted-foreground">{bundle.description}</p>
          <div className="mt-auto flex flex-wrap items-center justify-between gap-3 border-t border-edge pt-3">
            <span className="text-xs text-muted-foreground">
              {compositionText(bundle.composition)}
            </span>
            <div className="relative z-raised">
              <InstallButton
                target={bundle.id}
                covers={bundle.members}
                label="Install bundle"
                size="sm"
              />
            </div>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

function StarterKitCard({
  heading,
  bundle,
}: {
  readonly heading: string;
  readonly bundle: CatalogBundle;
}): ReactElement {
  return (
    <Card variant="inset">
      <CardHeader variant="rule">
        <TypographyEyebrow>{heading}</TypographyEyebrow>
        <CardTitle>
          <TextLink
            variant="quiet"
            cover
            render={<Link to="/b/$ns/$id" params={{ id: bundle.bundleId, ns: bundle.namespace }} />}
          >
            {bundle.name}
          </TextLink>
        </CardTitle>
      </CardHeader>
      <CardContent className="flex-1">
        <div className="flex h-full flex-col gap-3">
          <p className="line-clamp-2 text-sm text-muted-foreground">{bundle.description}</p>
          <div className="mt-auto flex flex-wrap items-center justify-between gap-3 border-t border-edge pt-3">
            <span className="text-xs text-muted-foreground">
              {compositionText(bundle.composition)}
            </span>
            <div className="relative z-raised">
              <InstallButton
                target={bundle.id}
                covers={bundle.members}
                label="Install kit"
                size="sm"
              />
            </div>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

export { BundleCard, StarterKitCard };
