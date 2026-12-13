/* Bundle form cards (details + catalog member picker) for /bundles/new and /b/$ns/$id/edit. */

import {
  Badge,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Checkbox,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Textarea,
} from "@basis/ui";
import type { ReactElement } from "react";

import type { CatalogPackage } from "#api/client.ts";
import { compositionText, countComposition } from "#domain/catalog.ts";

interface BundleDraft {
  readonly space: string;
  readonly name: string;
  readonly bundleId: string;
  readonly description: string;
  readonly members: readonly string[];
  readonly grantTeamItems: boolean;
}

function MemberPickerCard({
  members,
  packages,
  filterText,
  onFilterText,
  onToggle,
}: {
  readonly members: readonly string[];
  readonly packages: readonly CatalogPackage[];
  readonly filterText: string;
  readonly onFilterText: (next: string) => void;
  readonly onToggle: (id: string) => void;
}): ReactElement {
  const composition = countComposition(members, packages);
  const term = filterText.trim().toLowerCase();
  const filtered = packages.filter(
    (pkg) =>
      term === "" || pkg.name.toLowerCase().includes(term) || pkg.id.toLowerCase().includes(term),
  );

  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <CardTitle>Members ({String(members.length)} / 50)</CardTitle>
          <Badge variant="outline">{compositionText(composition)}</Badge>
        </div>
      </CardHeader>
      <CardContent>
        <div className="space-y-3">
          <Input
            type="search"
            aria-label="Filter packages"
            placeholder="Filter catalog packages…"
            value={filterText}
            onChange={(event) => {
              onFilterText(event.target.value);
            }}
          />
          <ul className="max-h-80 divide-y divide-edge overflow-auto rounded-md border border-edge">
            {filtered.map((pkg) => (
              <li
                key={pkg.id}
                className="flex items-center justify-between gap-2 px-3 py-2 text-sm"
              >
                <div className="flex items-center gap-2">
                  <Checkbox
                    id={`member-${pkg.id}`}
                    checked={members.includes(pkg.id)}
                    onCheckedChange={() => {
                      onToggle(pkg.id);
                    }}
                  />
                  <Label htmlFor={`member-${pkg.id}`}>
                    <span className="font-medium">{pkg.name}</span>{" "}
                    <span className="font-mono text-xs text-muted-foreground">{pkg.id}</span>
                  </Label>
                </div>
                <Badge variant="outline">v{pkg.version}</Badge>
              </li>
            ))}
          </ul>
        </div>
      </CardContent>
    </Card>
  );
}

function BundleDetailsCard({
  isEdit,
  namespaces,
  activeSpace,
  activeId,
  draft,
  onPatch,
}: {
  readonly isEdit: boolean;
  readonly namespaces: readonly string[];
  readonly activeSpace: string;
  readonly activeId: string;
  readonly draft: BundleDraft;
  readonly onPatch: (patch: Partial<BundleDraft>) => void;
}): ReactElement {
  const spaceItems = namespaces.map((ns) => ({ label: ns, value: ns }));

  return (
    <Card>
      <CardHeader>
        <CardTitle>Bundle details</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          {!isEdit && (
            <>
              <div className="space-y-2">
                <Label htmlFor="bundle-space">Space</Label>
                <Select
                  items={spaceItems}
                  value={activeSpace}
                  onValueChange={(next) => {
                    if (next !== null) {
                      onPatch({ space: next });
                    }
                  }}
                >
                  <SelectTrigger id="bundle-space" className="w-full">
                    <SelectValue placeholder="Choose space" />
                  </SelectTrigger>
                  <SelectContent>
                    {spaceItems.map((item) => (
                      <SelectItem key={item.value} value={item.value}>
                        {item.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              <div className="space-y-2">
                <Label htmlFor="bundle-id">Bundle ID</Label>
                <Input
                  id="bundle-id"
                  value={activeId}
                  onChange={(event) => {
                    onPatch({ bundleId: event.target.value });
                  }}
                  placeholder="onboarding"
                />
              </div>
            </>
          )}
          <div className="space-y-2 md:col-span-2">
            <Label htmlFor="bundle-name">Name</Label>
            <Input
              id="bundle-name"
              value={draft.name}
              onChange={(event) => {
                onPatch({ name: event.target.value });
              }}
              placeholder="First-Day Starter Kit"
            />
          </div>
          <div className="space-y-2 md:col-span-2">
            <Label htmlFor="bundle-desc">Description</Label>
            <Textarea
              id="bundle-desc"
              rows={3}
              value={draft.description}
              onChange={(event) => {
                onPatch({ description: event.target.value });
              }}
            />
          </div>
          <div className="flex items-center gap-2 text-sm md:col-span-2">
            <Checkbox
              id="bundle-grant"
              checked={draft.grantTeamItems}
              onCheckedChange={(checked) => {
                onPatch({ grantTeamItems: checked });
              }}
            />
            <Label htmlFor="bundle-grant">
              Grant access to private packages from this space when shared
            </Label>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

export { BundleDetailsCard, MemberPickerCard };
export type { BundleDraft };
