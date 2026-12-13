/* AI-app compatibility list showing Tier 1 apps prominently and Tier 2 under a Collapsible. */

import {
  Badge,
  CheckIcon,
  ChevronDownIcon,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  TextLink,
} from "@basis/ui";
import { useState } from "react";
import type { ReactElement } from "react";

import type { Transport } from "#domain/catalog.ts";
import { compatibility } from "#domain/targets.ts";
import type { Compatibility } from "#domain/targets.ts";

function CompatibilityStatus({ works }: { readonly works: Compatibility["works"] }): ReactElement {
  if (works === "yes") {
    return (
      <span className="inline-flex items-center gap-1 text-xs text-muted-foreground">
        <span className="inline-flex text-success">
          <CheckIcon aria-hidden="true" className="size-3.5" />
        </span>
        <span>Supported</span>
      </span>
    );
  }
  return (
    <Badge variant={works === "some" ? "warning" : "destructive"} dot>
      {works === "some" ? "Partial" : "Not supported"}
    </Badge>
  );
}

function CompatibilityRow({ row }: { readonly row: Compatibility }): ReactElement {
  return (
    <li className="space-y-1 py-2">
      <div className="flex items-center justify-between gap-2 text-sm">
        <span>{row.app}</span>
        <CompatibilityStatus works={row.works} />
      </div>
      {row.note !== null && <p className="text-xs text-muted-foreground">{row.note}</p>}
    </li>
  );
}

function WorksInList({
  hasSkills,
  transports,
}: {
  readonly hasSkills: boolean;
  readonly transports: readonly Transport[];
}): ReactElement {
  const [open, setOpen] = useState(false);
  const rows = compatibility(hasSkills, transports);
  const tier1 = rows.filter((row) => row.tier === 1);
  const tier2 = rows.filter((row) => row.tier === 2);

  return (
    <div className="space-y-2">
      <ul className="divide-y divide-edge">
        {tier1.map((row) => (
          <CompatibilityRow key={row.app} row={row} />
        ))}
      </ul>
      <Collapsible open={open} onOpenChange={setOpen}>
        <CollapsibleTrigger
          render={
            <TextLink
              render={
                <button
                  type="button"
                  aria-label={open ? "Hide other apps" : `More apps (${String(tier2.length)})`}
                />
              }
            >
              <span className="inline-flex items-center gap-1">
                <span>{open ? "Hide other apps" : `More apps (${String(tier2.length)})`}</span>
                <ChevronDownIcon aria-hidden="true" className="size-3.5" />
              </span>
            </TextLink>
          }
        />
        <CollapsibleContent>
          <ul className="mt-1 divide-y divide-edge">
            {tier2.map((row) => (
              <CompatibilityRow key={row.app} row={row} />
            ))}
          </ul>
        </CollapsibleContent>
      </Collapsible>
    </div>
  );
}

export { WorksInList };
