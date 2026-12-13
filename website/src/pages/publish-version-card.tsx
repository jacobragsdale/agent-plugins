/* Version & release notes card for /publish and /p/$ns/$pkg/upload. */

import {
  Badge,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@basis/ui";
import type { ReactElement } from "react";

import { nextVersion } from "#domain/format.ts";

import type { PublishFormState } from "./publish-cards.tsx";

const bumps = ["patch", "minor", "major"] as const;

function PublishVersionCard({
  existingVersions,
  computedVersion,
  form,
  onPatch,
}: {
  readonly existingVersions: readonly string[];
  readonly computedVersion: string;
  readonly form: PublishFormState;
  readonly onPatch: (patch: Partial<PublishFormState>) => void;
}): ReactElement {
  const bumpItems = bumps.map((kind) => ({
    label: `${kind.charAt(0).toUpperCase()}${kind.slice(1)} (${nextVersion(existingVersions, kind)})`,
    value: kind,
  }));

  return (
    <Card>
      <CardHeader>
        <div className="flex items-center justify-between">
          <CardTitle>Version &amp; release notes</CardTitle>
          <Badge variant="outline">v{computedVersion}</Badge>
        </div>
      </CardHeader>
      <CardContent>
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          <div className="space-y-2">
            <Label htmlFor="pub-bump">Version bump</Label>
            <Select
              items={bumpItems}
              value={form.bump}
              onValueChange={(next) => {
                if (next === "patch" || next === "minor" || next === "major") {
                  onPatch({ bump: next });
                }
              }}
            >
              <SelectTrigger id="pub-bump" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {bumpItems.map((item) => (
                  <SelectItem key={item.value} value={item.value}>
                    {item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="space-y-2">
            <Label htmlFor="pub-tags">Tags (comma-separated)</Label>
            <Input
              id="pub-tags"
              value={form.tags}
              onChange={(event) => {
                onPatch({ tags: event.target.value });
              }}
              placeholder="sql, database, review"
            />
          </div>
          <div className="space-y-2 md:col-span-2">
            <Label htmlFor="pub-changelog">Changelog</Label>
            <Input
              id="pub-changelog"
              value={form.changelog}
              onChange={(event) => {
                onPatch({ changelog: event.target.value });
              }}
              placeholder="What changed in this version?"
            />
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

export { PublishVersionCard };
